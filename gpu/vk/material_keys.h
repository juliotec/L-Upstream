// Material modules and their pipelines. Draw selectors and uniform values
// do not change the compiled shader. Keep the words to verify hash hits.
#pragma once

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstdio>
#include <iterator>
#include <memory>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

namespace lsvk::material_keys {

// A blended draw can sample another scene target before an opaque batch
// replays. Both views can be reserved before either scene is ready.
// Each capture lasts until the next frame or a conflict with that view.
template<class Handle, class Image>
class SceneCopies {
public:
    struct Source {
        Handle image;
        uint64_t id;
        uint32_t level, layer, width, height, format;
        bool operator==(const Source&) const = default;
    };

    template<class Reserve>
    const Image* get(uint64_t frame, const Source& src, Reserve reserve) {
        Slot* free = nullptr;
        for (auto& slot : slots) {
            const auto& old = slot.source;
            if (old.image && slot.frame == frame) {
                if (old == src) return &slot.snapshot;
                // A recycled handle or a different view of the same target
                // cannot be treated as an independent background.
                if (old.image == src.image || old.id == src.id) return nullptr;
            } else if (!free || (old.width == src.width && old.height == src.height && old.format == src.format)) {
                free = &slot;
            }
        }
        if (!free || !reserve(free->snapshot)) return nullptr;
        free->source = src;
        free->frame = frame;
        free->captured = false;
        return &free->snapshot;
    }

    template<class Match, class Copy>
    void capture(uint64_t frame, Match matches, Copy copy) {
        for (auto& slot : slots) {
            if (!slot.source.image || slot.frame != frame || slot.captured || !matches(slot.snapshot)) continue;
            copy(slot.source, slot.snapshot);
            slot.captured = true;
            return;
        }
    }

    // Drop only the matching source association. The recording may still
    // reference its image and view, which follow the usual retirement path.
    template<class Match>
    void invalidate(Match matches) {
        for (auto& slot : slots)
            if (slot.source.image && matches(slot.snapshot)) slot.source.image = {};
    }

    // Even an invalidated source can own a reusable allocation.
    template<class Retire>
    void release(Retire retire) {
        for (auto& slot : slots) {
            retire(slot.snapshot);
            slot = {};
        }
    }

private:
    struct Slot {
        Source source{};
        uint64_t frame = 0;
        Image snapshot{};
        bool captured = false;
    } slots[2]{};
};

struct Key {
    uint64_t program, variant, shader;
    std::shared_ptr<const std::vector<uint32_t>> words;

    bool operator==(const Key& k) const {
        return program == k.program && variant == k.variant && shader == k.shader &&
               (words == k.words || (words && k.words && *words == *k.words));
    }
};

inline uint64_t mix(uint64_t x) {
    x = (x ^ (x >> 30)) * 0xbf58476d1ce4e5b9ull;
    x = (x ^ (x >> 27)) * 0x94d049bb133111ebull;
    return x ^ (x >> 31);
}

struct Hash {
    size_t operator()(const Key& k) const { return size_t(mix(k.program + mix(k.variant + mix(k.shader)))); }
};

// Pipeline workers and recorded commands retain pointers into these entries.
// Never evict a live entry. Bound all admissions, even failed variants and
// released hooks. At 256 KiB per shader this retains at most 64 MiB of code.
inline constexpr size_t kSessionVariants = 256;
template<class Value>
class VariantCache {
    std::unordered_map<Key, Value, Hash> entries;
public:
    Value* acquire(const Key& key) {
        if (auto it = entries.find(key); it != entries.end()) return &it->second;
        if (entries.size() >= kSessionVariants) return nullptr;
        return &entries.try_emplace(key).first->second;
    }
    size_t size() const { return entries.size(); }
};

// One worker request per program and exact shader, shared by explicit
// preloads and replacement selectors. Kept under the variant cache lock.
class Preloads {
    struct Request {
        uint64_t seen = 0, due = 0;
        unsigned attempts = 0;
        bool pending = false;
    };
    std::unordered_map<Key, std::shared_ptr<Request>, Hash> active;
    uint64_t revision = 0;

public:
    using Ticket = std::weak_ptr<Request>;

    // Called only for a new hook generation. Retain the retry budget when
    // sliders move or a preload becomes an active replacement. Releasing
    // the last user expires its ticket, including any job still in the queue.
    template<class Table>
    void update(const Table& hooks) {
        ++revision;
        const auto keep = [&](const auto& m) {
            if (!m.program || !m.words || m.words->empty()) return; // geometry-only selector
            auto& r = active[Key{m.program, 0, m.shader_id, m.words}];
            if (!r) r = std::make_shared<Request>();
            r->seen = revision;
        };
        for (const auto& m : hooks.materials) keep(m);
        for (const auto& m : hooks.material_preloads) keep(m);
        for (auto it = active.begin(); it != active.end();) {
            if (it->second->seen != revision) it = active.erase(it);
            else ++it;
        }
    }

    // Wake at the next possible retry, never scan a settled list each frame.
    // A worker still busy at its deadline cannot trigger a duplicate job.
    template<class Submit>
    uint64_t poll(uint64_t now, Submit submit) {
        constexpr unsigned delays[] = {30, 120, 600};
        uint64_t wake = UINT64_MAX;
        for (const auto& [key, r] : active) {
            if (r->due <= now) {
                if (r->pending) {
                    r->due = now + 30;
                } else {
                    r->pending = true;
                    r->due = r->attempts < std::size(delays) ? now + delays[r->attempts++] : UINT64_MAX;
                    submit(key, Ticket(r));
                }
            }
            wake = std::min(wake, r->due);
        }
        return wake;
    }

    static void finish(const Ticket& ticket, bool retry) {
        if (auto r = ticket.lock()) {
            r->pending = false;
            if (!retry) r->due = UINT64_MAX;
        }
    }
};

// A material gets its own pipeline id, distinct from the original, every
// combination of GI, reflections and coat, and all prior material keys.
template<class Mark>
uint64_t claim(const Key& k, std::unordered_set<uint64_t>& used, Mark mark) {
    uint64_t id = mix(k.variant + mix(k.shader) + 0x4d4154455249414cull);
    const auto reserved = [&](uint64_t value) {
        if (!value || value == k.variant) return true;
        for (int bits = 1; bits < 8; ++bits)
            if (value == (k.variant ^ mark(bits))) return true;
        return false;
    };
    while (reserved(id) || !used.insert(id).second) ++id;
    return id;
}

// A material keeps the game's key for draw hooks and cache lookup. Only the
// driver quarantine and preparation journal use this identity, shared by
// both modules and all pipelines of the shader variant claimed above. A base
// colour's variant has one too: its fault only takes the tint away.
template<class Program>
uint64_t fault_key(const Program& p) {
    if (!p.refractive && !p.base_colour) return p.key;
    uint64_t key = mix(p.key + mix(p.variant));
    while (!key || key == p.key) ++key; // zero asks make_module for the current translation
    return key;
}

// What a log line says after the game's key of a program with an identity of its own: which variant, and the key it is on record by
template<class Program>
std::string fault_note(const Program& p) {
    const uint64_t key = fault_key(p);
    if (key == p.key) return {};
    char note[80];
    std::snprintf(note, sizeof note, ", its %s variant (on record as %016llx)", p.refractive ? "material" : "tint", (unsigned long long)key);
    return note;
}

} // namespace lsvk::material_keys
