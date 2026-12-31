// The lit variants of the Ray tracing rows that change the game's own lighting programs (vk_rt.h): global illumination adds a
// term to a lit fragment stage's ambient light, and the reflections replace its environment-map lookup with a traced one. And of
// a mod's coat (vk_coat.h: snow over what faces the sky), which is asked for by the draw, not by a row, and goes with either. The
// rows change while the game runs, so a program is not patched when it is translated (every player's programs would carry it,
// rows on or off, and a row would take a restart): a patched copy of it, a variant, is made the first time a draw wants it and
// drawn with once its own pipelines are built (vk_draw.cpp draw: its graphics pipeline and, for the mesh fallback, its compute
// pipelines, each on a worker behind every build of the game's own, jobs_push_late). Until then the program's own is drawn with, so a row switched on shows no gap.
//
// A base colour hook needs its tint on the first direct draw, including when a wet material replaces a dry one.
// A colour just set is prepared on a worker first (tint_prepare), and its draws keep the game's colours until then; one drawn after
// waits only for what the preparation did not know of.
// The draw can take the queued job itself. A mesh fallback still needs its separate compute pipelines. With a coat as well it is not
// waited for (Program::tint_waited): the draw has its tint alone until the one with both is made.
//
// A variant is a Program of its own: its stages' modules are made again from the SPIR-V the program cache keeps (the program's own
// may be let go once the precompile has built its pipelines), the fragment stage's with the patches. Its variant number differs
// from the program's, so its pipelines have keys of their own, and none of them is noted in the pipeline state lists
// (vk_draw.cpp graphics_pipeline). Its layout has the patches' descriptor sets after the program's own (Program::rt_gi,
// Program::rt_refl, Program::coat_set), bound by the draw's hooks (gi_bind_set, refl_bind_set, coat::bind_set).
#include "vk_rt.h"

#include <algorithm>
#include <atomic>
#include <chrono>
#include <memory>
#include <mutex>
#include <optional>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include "base_colour_spirv.h"
#include "rt_roles_spirv.h"
#include "coat_view.h"   // (kFades)
#include "fallback_lanes.h"
#include "fallback_size_policy.h"
#include "vk_coat.h"
#include "vk_internal.h"
#include "material_spirv.h"
#include "material_keys.h"
#include "vk_jobs.h"
#include "vk_pipelines.h"
#include "vk_progcache.h"
#include "vk_shader.h"
#include "vk_texture.h"   // (texture_frame_no)
#include "vk_work.h"   // (after the others: its module destructions drain the recorder first, RX_VK_RECORDER=defer)

namespace lsvk {
extern int64_t presents_now;   // vk_replay.cpp, read by material_variant on the draw thread
}

namespace lsvk::rt {
namespace {

constexpr int kCoat = 4, kColour = 8;
constexpr int kColourShapes = 8;   // (a program's distinct base colour shapes, at most: each with any of the rows and the coat)

enum class Made : uint8_t { None, Building, Ready, Impossible };
struct Slot {
    int bits = 0;   // (what is wanted, or'ed: 1 global illumination, 2 reflections, kCoat a mod's coat, kColour base colour)
    uint64_t shape = 0;   // (with base colour: the layers' shapes it is made for, BaseColour::shape_hash)
    Made made = Made::None;
    // A colour draw needs its own build on this frame. Slots can move or be replaced while the job runs.
    std::shared_ptr<std::atomic<bool>> done;
    std::unique_ptr<Program> program;
    // (None again after a job found the program's code not saved yet, a program translated in this run: not tried again
    //  before this, so a draw a frame does not queue a job a frame)
    std::chrono::steady_clock::time_point retry_at{};
    bool late = false;    // (a tint's, first asked for while it was being prepared: no draw waits for it)
    uint16_t tries = 0;   // (and at most 300 times, half a minute: a code never saved is Impossible after)
};
struct Entry {
    const Program* plain = nullptr;
    // (one a patch set and layers' shape: the draws of one program may take several, each model its own layers,
    //  gfx.programs.baseColour's band.draw. A shape no hook names any more stays, as a variant never is freed)
    std::vector<Slot> slots;
    Slot* find(int bits, uint64_t shape) {
        for (Slot& s : slots)
            if (s.bits == bits && s.shape == shape) return &s;
        return nullptr;
    }
};

std::mutex mu;
std::unordered_map<uint64_t, Entry> entries;   // (by the program's key and variant)
std::vector<std::unique_ptr<Program>> let_be;  // (variants of a program that is gone: a pipeline may still name one, so they stay)
// (the tints prepared, tint_prepare, by program and shape)
struct Tint {
    bool preparing = true;   // (still on its way: its shader or its pipelines)
    std::vector<std::unique_ptr<Program>> made;   // (its variants no draw has asked for yet, one for each of the program's own: lit_variant takes it)
};
std::unordered_map<uint64_t, std::unordered_map<uint64_t, Tint>> tints;
Tint* tint_of(uint64_t program, uint64_t shape) {   // (under mu)
    const auto of = tints.find(program);
    if (of == tints.end()) return nullptr;
    const auto it = of->second.find(shape);
    return it != of->second.end() ? &it->second : nullptr;
}

/// A tint's layout, made before another thread can have the variant: draws and the worker share it from then on, and a layout is
/// plain fields that neither may find half made. Without mu held. False: not to be had, the variant is given to nobody
bool lay_out(Program& v) {
    program_layout(v);
    return v.layout && !v.failed;
}

std::vector<Program*> coming;                  // (the coat's variants coming in, Program::coat_fade below its last step; the render thread's)

uint64_t entry_key(const Program& p) { return (p.key * 0x9e3779b97f4a7c15ull) ^ (p.variant + 0x517cc1b727220a95ull); }

/// What make() reads of a program, copied while the program is known to stand (lit_variant, under the draw that names it): the
/// late job runs after, when the program may have been made again or let go, so it reads this copy alone
std::unique_ptr<Program> snapshot(const Program& plain) {
    auto c = std::make_unique<Program>();
    c->key = plain.key, c->variant = plain.variant;
    c->failed = plain.failed, c->compute = plain.compute;
    c->stages = plain.stages;
    c->workgroup = plain.workgroup, c->shared_memory = plain.shared_memory;
    c->mesh = plain.mesh, c->curve = plain.curve;
    c->presence_words = plain.presence_words;
    c->fallback = plain.fallback, c->fallback_task = plain.fallback_task, c->fallback_topology = plain.fallback_topology;
    c->fallback_vertices_per_workgroup = plain.fallback_vertices_per_workgroup;
    c->fallback_record_words = plain.fallback_record_words, c->fallback_payload_words = plain.fallback_payload_words;
    c->fallback_task_threads = plain.fallback_task_threads;
    c->answers = plain.answers, c->questions = plain.questions;
    std::copy(std::begin(plain.codes), std::end(plain.codes), std::begin(c->codes));
    return c;
}

/// Where a program's base colour is made (rt_roles_spirv.h), found in the game's own code: the patches after it add code and keep its
/// ids, and the tint goes in right where the colour is made. So a coat lies over the tinted colour, and is not tinted itself
class TintPlace {
public:
    explicit TintPlace(const std::vector<uint32_t>& code)
        : why(rt_roles_spirv::reason_text(rt_roles_spirv::roles_find(code.data(), code.size(), nullptr, 0, roles))) {}

    bool patch(std::vector<uint32_t>& code, const BaseColour& layers, uint64_t program) {
        std::vector<uint32_t> patched;
        bool done = roles.material_id[0] && base_colour_spirv::patch(code, roles.material_id, layers, patched, &why);
        if (!done && roles.albedo[0] != rt_roles_spirv::kNone)
            done = base_colour_spirv::patch(code, roles.albedo_id, layers, patched, &why);
        if (done) code.swap(patched);
        // (the order of the channels not told by the program's code: tinted all the same, in the code's own order, and the log says so)
        logf("vk: base colour %016llx: %s (%u layers)%s", (unsigned long long)program, done ? "patched" : why, layers.layers,
             done && !roles.channels_known ? ", which channel is red, green or blue a guess: check the colour in the game" : "");
        return done;
    }

private:
    rt_roles_spirv::Roles roles;
    const char* why = nullptr;
};

struct Replacement {
    const std::vector<uint32_t>& words;
    uint64_t variant;
    bool missing = false;   // the program cache may not have saved its stage yet
};

/// The variant for `bits` of plain (a snapshot), or for a mod's material; null: the program takes no patch, or a stage's SPIR-V is not
/// to be had (`later`, a lit variant's: not yet, a program translated in this run whose code is still being saved; it may be had at a
/// later try). `tint`: the base colour layers, with kColour
std::unique_ptr<Program> make(const Program& plain, int bits, Replacement* material = nullptr, const BaseColour* tint = nullptr,
                              bool* later = nullptr) {
    if (plain.failed || plain.compute || plain.stages.empty()) return nullptr;
    size_t fragment = plain.stages.size();
    for (size_t k = 0; k < plain.stages.size(); k++)
        if (plain.stages[k].vk_stage == VK_SHADER_STAGE_FRAGMENT_BIT) fragment = k;
    if (fragment == plain.stages.size()) return nullptr;
    // (the fragment stage first: most programs are not lit, and take no patch)
    std::vector<uint32_t> code;
    if (!program_cache_stage_code(plain, fragment, code)) {
        if (material) material->missing = true;
        else if (later) *later = true;
        return nullptr;
    }
    bool gi = false;
    uint32_t refl = 0;
    std::vector<uint32_t> vertex;
    uint8_t coat_set = 0;
    bool tinted = false;
    if (material) {
        if (plain.stages.size() != 2 || plain.stages[1 - fragment].vk_stage != VK_SHADER_STAGE_VERTEX_BIT) return nullptr;
        if (!program_cache_stage_code(plain, 1 - fragment, vertex)) {
            material->missing = true;
            return nullptr;
        }
        // Keep the vertex transform and its binding numbers. Only the validated
        // replacement words execute in the fragment stage.
        if (!material_spirv::prepare(vertex, code)) {
            logf("vk: material: program %016llx has an incompatible interface", (unsigned long long)plain.key);
            return nullptr;
        }
    } else {
        std::optional<TintPlace> place;
        if (tint) place.emplace(code);   // (before the patches)
        // (the coat first: the traced light goes into the ambient where the game has made it, and the coat's part of the ambient, its hue
        // taken out, stands on what they made of it. After them it finds the ambient of one program in three)
        const bool coated = (bits & kCoat) && coat::patch_fragment(code, plain.mesh || plain.fallback);
        if (bits & 1) gi = gi_patch_fragment(code);
        if (bits & 2) refl = refl_patch_fragment(code, gi);
        if (place) tinted = place->patch(code, *tint, plain.key);
        if (!gi && !refl && !coated && !tinted) return nullptr;
        const uint32_t coat = 1 + (gi ? 1u : 0u) + (refl ? 1u : 0u);   // (its set, after the others: 1, 2 or 3)
        if (coated && !coat::patched_set(code, coat)) return nullptr;
        if (coated) coat_set = uint8_t(coat);
    }
    auto v = snapshot(plain);
    v->rt_gi = gi, v->rt_refl = (uint8_t)refl;
    v->coat_set = coat_set;
    v->refractive = material != nullptr;
    v->base_colour = tinted, v->base_colour_shape = tinted ? tint->shape_hash : 0;
    v->plain_variant = plain.variant;
    // (a number of its own: its pipelines are keyed by it, so each layers' shape has its own)
    v->variant = material ? material->variant : plain.variant ^ lit_mark(bits, tint ? tint->shape_hash : 0);
    const uint64_t fault_key = material_keys::fault_key(*v);
    bool ok = true;
    for (size_t k = 0; k < v->stages.size() && ok; k++) {
        Stage& st = v->stages[k];
        std::vector<uint32_t> own;
        const std::vector<uint32_t>* words = &code;
        if (material) {
            words = k == fragment ? &material->words : &vertex;
            // The replacement reads set 1 only. When the vertex bindings come
            // first, remove the obsolete fragment bindings from set 0 without
            // renumbering the vertex shader. Keep the bank sizes for glass_set.
            if (k == fragment && fragment == 1) {
                st.info.constant_buffer_descriptors.clear();
                st.info.storage_buffers_descriptors.clear();
                st.info.texture_buffer_descriptors.clear();
                st.info.image_buffer_descriptors.clear();
                st.info.texture_descriptors.clear();
                st.info.image_descriptors.clear();
            }
        } else if (k != fragment) {
            ok = program_cache_stage_code(plain, k, own);
            if (!ok && later) *later = true;
            words = &own;
        }
        st.module = ok ? make_module(*words, fault_key, nullptr) : VK_NULL_HANDLE;
        ok = ok && st.module != VK_NULL_HANDLE;
        // (recompute SPIR-V metadata on the final fragment module — patched or material replacement:
        // rt_refl_lookup.frag / replacements may add subgroup ops and change word/Phi counts, so wave64_policy must scan *words)
        if (k == fragment && ok) {
            st.words = (uint32_t)std::min<size_t>(words->size(), UINT32_MAX);
            st.phis = fallback_size::spirv_phis(words->data(), words->size());
            st.calls = fallback_size::spirv_calls(words->data(), words->size());
            st.lane_free = fallback_lanes::spirv_lane_free(words->data(), words->size());
        }
        st.code_at = 0, st.code_words = 0;   // (its module stays: nothing lets it go or makes it again)
    }
    if (!ok) {
        for (Stage& st : v->stages)
            if (st.module && (st.module != plain.stages[&st - v->stages.data()].module)) vkDestroyShaderModule(dev.device, st.module, nullptr);
        return nullptr;
    }
    v->ready.store(true, std::memory_order_release);
    return v;
}

// The cache owns the immutable program for the session, just as for lit
// variants. Pipeline workers and recorded draws may still refer to it after
// a hook is removed. Only active hooks can select it or request more work.
using material_keys::Key;
struct MaterialSlot : Slot {
    uint64_t id = 0, retry = 0;
};
material_keys::VariantCache<MaterialSlot> modules;
std::unordered_map<uint64_t, std::unordered_set<uint64_t>> claimed;
material_keys::Preloads requests;

// Both paths hold mu. A full session cache must still serve exact hits.
MaterialSlot* material_slot(const Key& key) {
    auto* slot = modules.acquire(key);
    static bool warned = false;
    if (!slot && !warned) {
        warned = true;
        logf("vk: material: session limit of %zu variants reached, new variants keep the game material",
             material_keys::kSessionVariants);
    }
    return slot;
}

// Under mu. Both the first draw and the prewarm take this path. Entries are
// never erased, so a worker can finish outside the lock using a stable pointer.
bool begin_material(MaterialSlot& slot, const Key& key, uint64_t now) {
    if (slot.made != Made::None || now < slot.retry) return false;
    if (!slot.id) slot.id = material_keys::claim(key, claimed[key.program], [](int bits) { return lit_mark(bits); });
    slot.retry = now + 30; // only consulted after a transient missing stage
    slot.made = Made::Building;
    return true;
}

// The original may be a borrowed cache record, or a draw's private snapshot.
// Do not publish a half-built layout to a draw racing the worker.
bool build_material(MaterialSlot& slot, const Program& plain, const Key& key, bool early) {
    Replacement replacement{*key.words, slot.id};
    std::unique_ptr<Program> v;
    bool warm = false;
    try {
        v = make(plain, 0, &replacement);
        if (v) {
            program_layout(*v);
            if (v->failed || !v->layout) {
                for (auto& s : v->stages) vkDestroyShaderModule(dev.device, s.module, nullptr);
                if (v->layout) vkDestroyPipelineLayout(dev.device, v->layout, nullptr);
                if (v->set_layout) vkDestroyDescriptorSetLayout(dev.device, v->set_layout, nullptr);
                v.reset();
            } else if (early) {
                warm = prepare_glass_pipeline(plain, *v);
            }
        }
    } catch (...) {
        std::lock_guard lk(mu);
        slot.made = Made::Impossible;
        throw;
    }
    std::lock_guard lk(mu);
    if (replacement.missing) {
        slot.made = Made::None;
        return false;
    }
    slot.made = v ? Made::Ready : Made::Impossible;
    slot.program = std::move(v);
    if (slot.program)
        logf("vk: material: %016llx variant %016llx shader %016llx: %s", (unsigned long long)key.program,
             (unsigned long long)key.variant, (unsigned long long)key.shader,
             warm ? "pipeline prewarmed" : early ? "modules prewarmed, pipeline on demand" : "modules ready on demand");
    return true;
}

void warm_material(const Key& target, const material_keys::Preloads::Ticket& request, uint64_t now) {
    if (request.expired()) return;
    bool found = false, retry = false;
    program_cache_borrow(target.program, [&](Program& plain) {
        if (request.expired()) return;
        found = true;
        if (plain.failed || plain.compute || plain.stages.size() != 2) return;
        Key key = target;
        key.variant = plain.variant;
        MaterialSlot* slot;
        {
            std::lock_guard lk(mu);
            slot = material_slot(key);
            if (!slot) return;
            if (!begin_material(*slot, key, now)) {
                if (slot->made == Made::None || slot->made == Made::Building) retry = true;
                return;
            }
        }
        if (!build_material(*slot, plain, key, true)) retry = true;
    });
    // Early startup can precede the cache. Avoid continuous disk probes on
    // an empty install. A real draw always has its own path, even after this.
    std::lock_guard lk(mu);
    requests.finish(request, !found || retry);
}

}   // namespace

uint64_t material_poll(const program_hooks::Table* changed, uint64_t now) {
    std::lock_guard lk(mu);
    if (changed) requests.update(*changed);
    return requests.poll(now, [now](const Key& target, material_keys::Preloads::Ticket ticket) {
        jobs_push_late([target, ticket, now] { warm_material(target, ticket, now); }, nullptr, [ticket] {
            std::lock_guard failed_lk(mu);
            requests.finish(ticket, false);
        });
    });
}

Program* material_variant(const Program& plain, const program_hooks::Material& m) {
    if ((m.program && m.program != plain.key) || !m.words || m.words->empty() ||
        !plain.ready.load(std::memory_order_acquire) || plain.compute || plain.failed || plain.stages.size() != 2)
        return nullptr;
    const Key key{plain.key, plain.variant, m.shader_id, m.words};
    std::lock_guard lk(mu);
    auto* entry = material_slot(key);
    if (!entry) return nullptr;
    MaterialSlot& slot = *entry;
    if (slot.made == Made::Ready) return slot.program.get();
    if (!begin_material(slot, key, uint64_t(presents_now))) return nullptr;
    std::shared_ptr<Program> snap = snapshot(plain);
    jobs_push_late([&slot, snap, key] { build_material(slot, *snap, key, false); });
    return nullptr;
}

Program* lit_variant(const Program& plain, bool coated, const BaseColour* colour, bool ask, bool wait) {
    const int m = mode();
    int bits = scene_supported() ? ((m & kGI) ? 1 : 0) | ((m & kRefl) ? 2 : 0) : 0;
    if (coated) bits |= kCoat;
    // NullShader uses the tint bytes at 96..127 for descriptor presence. Keep the original program in that case.
    if (colour && !plain.presence_words) bits |= kColour;
    if (!bits || plain.compute || plain.failed || !plain.ready.load(std::memory_order_acquire)) return nullptr;
    // (a patch whose sets are not made yet waits for them: its draw hook makes them at the first draw after the row is on; one that
    // could not be made is not asked for: its program would name a set nothing binds)
    const int gs = (bits & 1) ? gi_state() : 1, rs = (bits & 2) ? refl_state() : 1;
    if (gs == 0 || rs == 0) return nullptr;
    if (gs == 2) bits &= ~1;
    if (rs == 2) bits &= ~2;
    // (those it cannot have, most programs of a scene for the coat: no lock for each of their draws. A tint's are by its shape: not here)
    if (!bits || (!(bits & kColour) && (plain.lit_none.load(std::memory_order_relaxed) >> bits & 1))) return nullptr;
    const uint64_t shape = (bits & kColour) ? colour->shape_hash : 0;
    // (made: no lock, no lookup. The coat's have one place for all the rows' settings: the last one drawn with, if it is this one. A tint's
    // have a place by the rows, the last one found, with a coat or without)
    const int quick = bits & kColour ? 4 | (bits & 3) : bits & kCoat ? 0 : bits;
    // (with the coat it is the one last drawn with, lit_drawn: kept until the next one draws, to draw with meanwhile)
    if (Program* ready = plain.rt_lit[quick].load(std::memory_order_acquire); ready && (ready->variant ^ plain.variant) == lit_mark(bits, shape))
        return ready;
    if (!ask) return nullptr;
    std::unique_lock lk(mu);
    Entry& e = entries[entry_key(plain)];
    if (e.plain != &plain) {   // (new, or the program was made again: what was made for the one before stays, unused)
        for (Slot& s : e.slots)
            if (s.program) let_be.push_back(std::move(s.program));
        e = Entry{};
        e.plain = &plain;
    }
    Slot* found = e.find(bits, shape);
    // (a variant is never freed, a pipeline may name it: so a program's colour shapes are few, or a band dragged live would
    //  keep a shader and its pipelines for each step of it all session. Past them the game's own colours are drawn)
    // (the cap counts distinct shapes: the same band with global illumination on and off is one shape, in two slots)
    const auto shapes = [&e] {
        std::vector<uint64_t> seen;
        for (const Slot& o : e.slots)
            if (o.shape && std::find(seen.begin(), seen.end(), o.shape) == seen.end()) seen.push_back(o.shape);
        return (int)seen.size();
    };
    if (!found && shape && shapes() >= kColourShapes &&
        std::none_of(e.slots.begin(), e.slots.end(), [shape](const Slot& o) { return o.shape == shape; })) {
        static std::atomic<int> told{0};
        if (told++ < 3)
            logf("vk: base colour %016llx: %d shapes made already, no more: its tint is left off until the session ends", (unsigned long long)plain.key, kColourShapes);
        return nullptr;
    }
    if (!found) found = &e.slots.emplace_back(), found->bits = bits, found->shape = shape;
    Slot& s = *found;
    if (Tint* t = shape && s.made != Made::Ready ? tint_of(plain.key, shape) : nullptr) {
        const auto it = std::find_if(t->made.begin(), t->made.end(), [&](const auto& v) { return v->variant == (plain.variant ^ lit_mark(bits, shape)); });
        if (s.made == Made::None && it != t->made.end()) {   // (the one prepared, its pipelines there or on their way: no second copy of it)
            s.program = std::move(*it), s.made = Made::Ready;
            t->made.erase(it);
        } else if (t->preparing) {
            s.late = true;
            if (!(bits & kCoat)) return nullptr;   // (the worker is making it. With a coat it is another variant, not prepared)
        }
    }
    if (s.late) wait = false;
    if (s.made == Made::None && std::chrono::steady_clock::now() < s.retry_at) return nullptr;
    const uint64_t key = entry_key(plain);
    auto finish_colour = [&](std::shared_ptr<std::atomic<bool>> done) -> Program* {
        lk.unlock();   // the job takes mu to publish, including when jobs_wait runs it here
        jobs_wait(*done);
        lk.lock();
        const auto it = entries.find(key);
        if (it == entries.end() || it->second.plain != &plain) return nullptr;
        const Slot* finished = it->second.find(bits, shape);
        if (!finished || finished->made != Made::Ready) return nullptr;
        Program* result = finished->program.get();
        const_cast<Program&>(plain).rt_lit[quick].store(result, std::memory_order_release);
        return result;
    };
    switch (s.made) {
    case Made::Ready:   // (noted on the program, which stands while its draw is recorded; the variant is never freed: let_be)
        if (quick || !s.program->coat_set) const_cast<Program&>(plain).rt_lit[quick].store(s.program.get(), std::memory_order_release);
        return s.program.get();
    case Made::Building: return s.done && wait ? finish_colour(s.done) : nullptr;
    case Made::Impossible:
        if (!(bits & kColour)) const_cast<Program&>(plain).lit_none.fetch_or(static_cast<uint8_t>(1 << bits), std::memory_order_relaxed);
        return nullptr;
    case Made::None: break;
    }
    const Program* from = &plain;   // (compared, never read, in the job: the program may be gone by then)
    std::shared_ptr<Program> snap = snapshot(plain);
    const BaseColour layers = (bits & kColour) ? *colour : BaseColour{};
    // (a Ray tracing variant goes behind the game's own builds: no draw waits for it. A base colour variant shows on the
    //  part that draws now, and the water's programs come all at once: it goes ahead of the others, or Link shows in the
    //  game's colours until they are built)
    auto job = [from, snap, bits, shape, key, layers] {
        bool later = false;
        std::unique_ptr<Program> v = make(*snap, bits, nullptr, bits & kColour ? &layers : nullptr, &later);
        const bool laid = !v || !(bits & kColour) || lay_out(*v);
        std::lock_guard lk(mu);
        if (!laid) let_be.push_back(std::move(v));
        const auto it = entries.find(key);
        if (it == entries.end() || it->second.plain != from) {   // (the program is gone meanwhile)
            if (v) let_be.push_back(std::move(v));
            return;
        }
        Slot* s = it->second.find(bits, shape);
        if (!s) {   // (never: a slot stays while its program does)
            if (v) let_be.push_back(std::move(v));
            return;
        }
        if (!v && later && ++s->tries < 300) {   // (its code is not saved yet: a draw after a moment tries again)
            s->made = Made::None;
            s->retry_at = std::chrono::steady_clock::now() + std::chrono::milliseconds(100);
            static std::atomic<int> waited{0};
            if (waited++ < 6)
                logf("vk: lit variant %016llx: its program's code is not saved yet: tried again in a moment", (unsigned long long)snap->key);
            return;
        }
        s->made = v ? Made::Ready : Made::Impossible;
        s->program = std::move(v);
        static std::atomic<int> told{0};
        if (s->program && (bits & (3 | kCoat)) && told++ < 6)
            logf("vk: rt: the first lit variants made (program %016llx:%s%s%s)", (unsigned long long)snap->key,
                 bits & 1 ? " global illumination" : "", bits & 2 ? " reflections" : "", bits & kCoat ? " a mod's coat" : "");
    };
    auto failed = [from, bits, shape, key] {   // (it threw: settled as Impossible, never Building for ever. Must not throw)
        std::lock_guard lk(mu);
        const auto it = entries.find(key);
        if (it == entries.end() || it->second.plain != from) return;
        if (Slot* s = it->second.find(bits, shape); s && s->made == Made::Building) s->made = Made::Impossible;
    };
    if ((bits & kColour) && !(bits & kCoat)) {
        auto done = std::make_shared<std::atomic<bool>>(false);
        jobs_push([job, done] {
            job();
            done->store(true, std::memory_order_release);
        }, true, done.get(), [failed, done] {
            failed();
            done->store(true, std::memory_order_release);
        });
        // Publish only after enqueue succeeds. The worker takes mu before it can settle this slot.
        s.done = done;
        s.made = Made::Building;
        return wait ? finish_colour(done) : nullptr;
    }
    jobs_push_late(std::move(job), nullptr, std::move(failed));
    s.made = Made::Building;
    return nullptr;
}

bool lit_warm(const Program& plain, const BaseColour& colour) { return lit_variant(plain, false, &colour, true, false) != nullptr; }

void tint_prepare(uint64_t program, const BaseColour& layers) {
    const uint64_t shape = layers.shape_hash;
    const int m = mode();
    int bits = kColour | (scene_supported() ? ((m & kGI) ? 1 : 0) | ((m & kRefl) ? 2 : 0) : 0);
    // (as lit_variant: the rows' sets not made yet, no variant is drawn with; not to be had, none has them)
    const int gs = (bits & 1) ? gi_state() : 1, rs = (bits & 2) ? refl_state() : 1;
    if (gs == 0 || rs == 0) return;
    if (gs == 2) bits &= ~1;
    if (rs == 2) bits &= ~2;
    {
        std::lock_guard lk(mu);
        auto& of = tints[program];
        if (of.contains(shape) || of.size() >= size_t(kColourShapes)) return;
        of.try_emplace(shape);
    }
    auto over = [program, shape] {
        std::lock_guard lk(mu);
        tints[program][shape].preparing = false;
    };
    jobs_push_late([program, layers, bits, over] {
        int made = 0;
        program_cache_borrow(program, [&](Program& plain) {
            if (plain.failed || plain.compute || plain.fallback || plain.presence_words) return;
            Program* v = nullptr;   // (never freed, whoever holds it: let_be)
            {
                std::lock_guard lk(mu);   // (a draw had it made before: that one)
                if (const auto it = entries.find(entry_key(plain)); it != entries.end())
                    if (Slot* s = it->second.find(bits, layers.shape_hash); s && s->made == Made::Ready) v = s->program.get();
            }
            if (!v) {
                std::unique_ptr<Program> own = make(plain, bits, nullptr, &layers);
                if (!own) return;
                const bool laid = lay_out(*own);
                std::lock_guard lk(mu);
                if (!laid) return let_be.push_back(std::move(own));
                v = own.get();
                // (before its pipelines: a draw meanwhile takes it, and asks for the states no note has without waiting for them)
                tints[program][layers.shape_hash].made.push_back(std::move(own));
            }
            made += prepare_tint_pipelines(plain, *v);   // (it only reads the variant, which a draw may have by now)
        });
        over();
        logf("vk: base colour %016llx: %d pipelines made ahead", (unsigned long long)program, made);
    }, nullptr, over);
}

bool tint_preparing(uint64_t program, uint64_t shape) {
    std::lock_guard lk(mu);
    const Tint* t = tint_of(program, shape);
    return t && t->preparing;
}

Program* lit_choice(const Program& plain, bool coated, bool rows, const BaseColour* colour, int nth) {
    if (nth == 0) return lit_variant(plain, coated, colour, true, true);
    if (nth == 1 && coated && !colour) {
        Program* last = plain.rt_lit[0].load(std::memory_order_acquire);
        return last && last->coat_set ? last : nullptr;
    }
    return nth == 2 && coated && (rows || colour) ? lit_variant(plain, false, colour, colour != nullptr, true) : nullptr;
}

void lit_drawn(const Program& plain, Program& v) {
    if (!v.coat_set) return;
    std::atomic<Program*>& kept = const_cast<Program&>(plain).rt_lit[0];
    Program* last = kept.load(std::memory_order_acquire);
    if (last == &v) return;
    if (!v.coat_fade) {
        v.coat_fade = last && last->coat_fade ? last->coat_fade : (uint8_t)1;
        if (v.coat_fade < coat_view::kFades - 1) coming.push_back(&v);
    }
    if (!v.base_colour) kept.store(&v, std::memory_order_release);   // (a tinted one is for its own draws alone)
}

void lit_present() {
    if (coming.empty() || texture_frame_no() % 4) return;   // (half a second at 60 frames a second)
    std::erase_if(coming, [](Program* v) { return ++v->coat_fade >= coat_view::kFades - 1; });
}

}   // namespace lsvk::rt
