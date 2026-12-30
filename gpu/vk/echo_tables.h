// (longshot) The echo's tables: what a stretch of the recorder's packets is given in place of the left eye's when it is run again
// for the right (vk_recorder.h, "the echo"). Two kinds, both written by the renderer and read by the recorder thread without a lock:
//   PlaceTable  a place in a buffer -> another place (an eye's copy of the camera): one for each recording, emptied as the
//               recording's slot is used again
//   ViewTable   an image view -> its twin on the other eye's layer: one for the run, a pair dropped as its image is destroyed
// The order that makes this safe: a pair is put before the packets that need it are published, and is taken away only when the
// recorder has run them all. Neither has memory before its first pair. Handles are kept as numbers, so this needs no Vulkan.
#pragma once

#include <atomic>
#include <cstddef>
#include <cstdint>
#include <memory>
#include <mutex>
#include <new>
#include <thread>

namespace lsvk::rec {

struct Place {
    uint64_t buffer = 0, offset = 0;
    bool operator==(const Place&) const = default;
};
inline size_t echo_hash(uint64_t a, uint64_t b = 0) {
    uint64_t h = (a ^ (b * 0x9E3779B97F4A7C15ull)) * 0xBF58476D1CE4E5B9ull;
    h ^= h >> 32;
    return (size_t)(h * 0x94D049BB133111EBull >> 40);
}

/// A recording's pairs of places. One thread puts (the producer); the recorder finds
class PlaceTable {
public:
    static constexpr size_t kSlots = 2048, kMost = kSlots * 3 / 4;
    PlaceTable() = default;
    PlaceTable(const PlaceTable&) = delete;
    PlaceTable& operator=(const PlaceTable&) = delete;

    /// Whether to is what from becomes in the echo from now on. false: the table is full (or has no memory), or from has another
    /// partner already
    bool put(Place from, Place to) {
        if (!own) {   // (the recorder may be looking already: an echo posted before the first pair)
            own.reset(new (std::nothrow) Slot[kSlots]);
            if (!own) return false;
            slots.store(own.get(), std::memory_order_release);
        }
        const uint64_t now = turn.load(std::memory_order_relaxed);
        for (size_t i = echo_hash(from.buffer, from.offset);; i++) {
            Slot& s = own[i & (kSlots - 1)];
            if (s.turn.load(std::memory_order_relaxed) != now) {
                if (n == kMost) return false;
                s.from_buffer.store(from.buffer, std::memory_order_relaxed), s.from_offset.store(from.offset, std::memory_order_relaxed);
                s.to_buffer.store(to.buffer, std::memory_order_relaxed), s.to_offset.store(to.offset, std::memory_order_relaxed);
                s.turn.store(now, std::memory_order_release);
                n++;
                return true;
            }
            if (s.from() == from) return s.to() == to;
        }
    }
    /// from's partner, of the pairs put in this turn
    bool find(Place from, uint64_t of_turn, Place& to) const {
        const Slot* const all = slots.load(std::memory_order_acquire);
        if (!all) return false;
        for (size_t i = echo_hash(from.buffer, from.offset);; i++) {
            const Slot& s = all[i & (kSlots - 1)];
            if (s.turn.load(std::memory_order_acquire) != of_turn) return false;
            if (s.from() == from) return to = s.to(), true;
        }
    }
    /// The recording's slot is used again: no pair left. Only once the recorder has run the slot's last recording
    void clear() { turn.fetch_add(1, std::memory_order_relaxed), n = 0; }
    uint64_t now() const { return turn.load(std::memory_order_relaxed); }
    size_t size() const { return n; }

private:
    struct Slot {
        std::atomic<uint64_t> turn{0}, from_buffer{0}, from_offset{0}, to_buffer{0}, to_offset{0};
        Place from() const { return {from_buffer.load(std::memory_order_relaxed), from_offset.load(std::memory_order_relaxed)}; }
        Place to() const { return {to_buffer.load(std::memory_order_relaxed), to_offset.load(std::memory_order_relaxed)}; }
    };
    std::unique_ptr<Slot[]> own;
    std::atomic<const Slot*> slots{nullptr};
    std::atomic<uint64_t> turn{1};
    size_t n = 0;
};

/// The run's pairs of image views. Any thread puts and drops (a lock among them); the recorder finds. A dropped pair's slot stays
/// taken (a lookup must not stop there) until another pair takes it, or until kDropped are: the table is then written anew in
/// place, and a lookup that met this starts over
class ViewTable {
public:
    static constexpr size_t kSlots = 16384, kMost = kSlots * 3 / 4, kDropped = kSlots / 8;   // (kMost: the pairs alive at once)
    enum class Found { nothing, twin, no_twin };
    ViewTable() = default;
    ViewTable(const ViewTable&) = delete;
    ViewTable& operator=(const ViewTable&) = delete;

    /// to is the view the echo takes in from's place. to 0: from is an eye's view whose twin could not be made (the echo keeps
    /// from, and counts it). false: kMost pairs are alive, or no memory
    bool put(uint64_t from, uint64_t to) {
        std::lock_guard lk(mu);
        if (!from || to == kGone) return false;
        if (!slots.load(std::memory_order_relaxed)) {
            own.reset(new (std::nothrow) Slot[kSlots]);
            if (!own) return false;
            slots.store(own.get(), std::memory_order_release);
        }
        Slot* gone = nullptr;
        for (size_t i = echo_hash(from);; i++) {
            Slot& s = own[i & (kSlots - 1)];
            const uint64_t at = s.from.load(std::memory_order_relaxed);
            const bool dropped = at && s.to.load(std::memory_order_relaxed) == kGone;
            if (at == from && !dropped) return s.to.store(to, std::memory_order_release), true;
            if (!gone && dropped) gone = &s;
            if (at && at != from) continue;
            if (live == kMost) return false;
            if (at) {   // (from itself, dropped before)
                s.to.store(to, std::memory_order_release);
            } else if (gone) {
                gone->to.store(to, std::memory_order_release);
                gone->from.store(from, std::memory_order_release);
            } else {
                if (used - live >= kDropped && !tidy()) return false;
                place(from, to), used++;
            }
            return live++, true;
        }
    }
    /// from is destroyed (its handle may be another view's next). Where the destroy itself is made: by then the recorder has run
    /// every packet that names it
    void drop(uint64_t from) {
        std::lock_guard lk(mu);
        if (!own || !from) return;
        for (size_t i = echo_hash(from);; i++) {
            Slot& s = own[i & (kSlots - 1)];
            const uint64_t at = s.from.load(std::memory_order_relaxed);
            if (!at) return;
            if (at != from) continue;
            if (s.to.load(std::memory_order_relaxed) == kGone) return;
            s.to.store(kGone, std::memory_order_release), live--;
            return;
        }
    }
    Found find(uint64_t from, uint64_t& to) const {
        const Slot* const all = slots.load(std::memory_order_acquire);
        if (!all || !from) return Found::nothing;
        for (;;) {
            const uint64_t before = tidied.load(std::memory_order_acquire);
            const uint64_t v = before & 1 ? kGone : look(all, from);
            // (a lookup that read anything written since tidy() began sees its mark here: every store to a slot is a release, and
            // every read in look() an acquire)
            if (before & 1 || tidied.load(std::memory_order_relaxed) != before) {
                std::this_thread::yield();
                continue;
            }
            if (v == kGone) return Found::nothing;
            return v ? (to = v, Found::twin) : Found::no_twin;
        }
    }

private:
    static constexpr uint64_t kGone = ~0ull;
    struct Slot {
        std::atomic<uint64_t> from{0}, to{0};
    };
    /// What is in from's slot; kGone without one
    static uint64_t look(const Slot* all, uint64_t from) {
        for (size_t i = echo_hash(from);; i++) {
            const Slot& s = all[i & (kSlots - 1)];
            const uint64_t at = s.from.load(std::memory_order_acquire);
            if (!at) return kGone;
            if (at == from) return s.to.load(std::memory_order_acquire);
        }
    }
    /// A pair in the first empty slot from its own on
    void place(uint64_t from, uint64_t to) {
        size_t i = echo_hash(from);
        while (own[i & (kSlots - 1)].from.load(std::memory_order_relaxed)) i++;
        own[i & (kSlots - 1)].to.store(to, std::memory_order_release);
        own[i & (kSlots - 1)].from.store(from, std::memory_order_release);
    }
    /// The table written anew with the pairs alive alone. false: no memory for them meanwhile
    bool tidy() {
        struct Pair { uint64_t from, to; };
        const std::unique_ptr<Pair[]> kept(new (std::nothrow) Pair[kMost]);
        if (!kept) return false;
        size_t n = 0;
        for (size_t i = 0; i < kSlots; i++) {
            const Pair p{own[i].from.load(std::memory_order_relaxed), own[i].to.load(std::memory_order_relaxed)};
            if (p.from && p.to != kGone) kept[n++] = p;
        }
        tidied.fetch_add(1, std::memory_order_relaxed);   // (odd: under way)
        for (size_t i = 0; i < kSlots; i++) own[i].from.store(0, std::memory_order_release);
        for (size_t i = 0; i < n; i++) place(kept[i].from, kept[i].to);
        tidied.fetch_add(1, std::memory_order_release);
        used = n;
        return true;
    }
    std::mutex mu;
    std::unique_ptr<Slot[]> own;
    std::atomic<Slot*> slots{nullptr};
    std::atomic<uint64_t> tidied{0};
    size_t live = 0, used = 0;   // (pairs alive; slots with one or with a dropped one)
};

}  // namespace lsvk::rec
