// Which lit variant a draw takes while the wanted one is being made (vk_rt_lit.cpp lit_variant, lit_choice and lit_drawn, cut): a ray
// tracing row switched while a coat lies keeps the coat, by the variant last drawn with, and the new one goes on from its fade. And a
// tinted draw (base_colour_push.h) has its tint from its first draw, its coat once the one with both is made.
#include "std_all.h"

#include "base_colour_push.h"
#include "check.h"
#include "coat_view.h"

namespace {

struct Program {
    uint64_t key = 0, variant = 0;
    bool compute = false, failed = false;
    int layout = 0;   // (as the renderer's: not atomic, and a draw that finds none makes it)
    std::atomic<bool> ready{true};
    uint8_t coat_set = 0, coat_fade = 0;
    std::atomic<uint8_t> lit_none{0};
    std::atomic<Program*> rt_lit[8]{};
    bool base_colour = false;
    uint16_t presence_words = 0;
    bool fallback = false;
};

constexpr int kCoat = 4, kColour = 8, kColourShapes = 8, kGI = 4, kRefl = 8;
int rows_on = 0;
int mode() { return rows_on; }
bool scene_supported() { return true; }
int gi_state() { return 1; }
int refl_state() { return 1; }
constexpr uint64_t lit_mark(int bits, uint64_t shape = 0) {
    return 0x5254000000004c49ull ^ static_cast<uint64_t>(bits) << 48 ^ shape * 0x9e3779b97f4a7c15ull;
}

enum class Made : uint8_t { None, Building, Ready, Impossible };
struct Slot {
    int bits = 0;
    uint64_t shape = 0;
    Made made = Made::None;
    std::shared_ptr<std::atomic<bool>> done;
    std::unique_ptr<Program> program;
    std::chrono::steady_clock::time_point retry_at{};
    bool late = false;
    uint16_t tries = 0;
};
struct Entry {
    const Program* plain = nullptr;
    std::vector<Slot> slots;
    Slot* find(int bits, uint64_t shape) {
        for (Slot& s : slots)
            if (s.bits == bits && s.shape == shape) return &s;
        return nullptr;
    }
};
std::mutex mu;
std::unordered_map<uint64_t, Entry> entries;
std::vector<std::unique_ptr<Program>> let_be;
std::vector<Program*> coming;
uint64_t entry_key(const Program& p) { return p.key; }
std::unique_ptr<Program> snapshot(const Program& p) {
    auto c = std::make_unique<Program>();
    c->key = p.key, c->variant = p.variant;
    return c;
}
int made = 0;
bool possible = true, saved = true;   // (saved: the program's code can be had)
struct Replacement;
std::unique_ptr<Program> make(const Program& p, int bits, Replacement*, const BaseColour* tint, bool* later = nullptr) {
    made++;
    if (!saved) return *later = true, nullptr;
    if (!possible) return nullptr;
    auto v = snapshot(p);
    v->variant ^= lit_mark(bits, tint ? tint->shape_hash : 0), v->coat_set = bits & kCoat ? 1 : 0, v->base_colour = bits & kColour;
    return v;
}
std::vector<std::function<void()>> jobs;
void jobs_push_late(std::function<void()> fn, void*, std::function<void()>) { jobs.push_back(std::move(fn)); }
int waits = 0;
void jobs_push(std::function<void()> fn, bool, std::atomic<bool>*, std::function<void()>) { jobs.push_back(std::move(fn)); }
void work() {
    for (auto& j : std::exchange(jobs, {})) j();
}
void jobs_wait(std::atomic<bool>& done) {   // (as the renderer's: a job still queued runs here)
    waits++, work();
    REQUIRE(done.load());
}
void logf(const char*, ...) {}
Program* on_disk = nullptr;   // (the program as the cache keeps it: null, not kept)
void program_cache_borrow(uint64_t key, const std::function<void(Program&)>& fn) {
    if (on_disk && on_disk->key == key) fn(*on_disk);
}
int layouts = 0;
bool layout_possible = true;
std::function<void()> laying;   // (what the draws do while a layout is made)
void program_layout(Program& p) {
    if (p.layout) return;
    layouts++;
    if (laying) laying();
    if (layout_possible) p.layout = 1;
    else p.failed = true;
}
std::vector<uint64_t> prepared;   // (the variants whose pipelines were made ahead)
std::function<void()> meanwhile;   // (what the draws do while they are)
int prepare_tint_pipelines(const Program&, const Program& tint) {
    if (meanwhile) meanwhile();
    return prepared.push_back(tint.variant), 1;
}

#include "cut/tint_state.inc"

#include "cut/lit_choice.inc"

/// What a draw takes, every pipeline of a made variant being there: its bits, -1 the game's own
int drawn(Program& p, bool coated, const BaseColour* colour = nullptr) {
    const bool rows = rows_on != 0;
    for (int nth = 0; nth < 3; nth++)
        if (Program* v = lit_choice(p, coated, rows, colour, nth)) {
            lit_drawn(p, *v);
            for (int bits = 1; bits < 16; bits++)
                if ((v->variant ^ p.variant) == lit_mark(bits, bits & kColour ? colour->shape_hash : 0)) return bits;
        }
    return -1;
}

}   // namespace

TEST_CASE("a row switched while a coat lies never takes the coat away, nor its fade back") {
    Program p;
    p.key = 7;
    CHECK(drawn(p, true) == -1);   // (being made)
    work();
    CHECK(drawn(p, true) == 4);
    Program& coat = *p.rt_lit[0].load();
    CHECK(coat.coat_fade == 1);
    coat.coat_fade = 5;
    for (const int rows : {kGI, kGI | kRefl, kRefl, 0}) {
        CAPTURE(rows);
        const int before = drawn(p, true);
        rows_on = rows;
        const int wanted = 4 | (rows & kGI ? 1 : 0) | (rows & kRefl ? 2 : 0);
        if (rows) CHECK(drawn(p, true) == before);   // (the one before, while the new one is made; back at none it is there)
        work();
        CHECK(drawn(p, true) == wanted);
        CHECK(p.rt_lit[0].load()->coat_fade == 5);
    }
    // (each came in half way, so each goes on coming in; the one gone back to is there once)
    CHECK(coming.size() == 4);
}

TEST_CASE("a coat coming takes no traced light away, and a draw without it takes no coat") {
    rows_on = kGI;
    coming.clear();
    Program p;
    p.key = 8;
    CHECK(drawn(p, false) == -1);
    work();
    CHECK(drawn(p, false) == 1);
    CHECK(drawn(p, true) == 1);   // (the rows' own, until the one with both is made)
    work();
    CHECK(drawn(p, true) == 5);
    CHECK(drawn(p, false) == 1);
    CHECK(p.rt_lit[0].load()->coat_fade == 1);
    CHECK(coming.size() == 1);
}

TEST_CASE("a variant a program cannot have is tried once") {
    rows_on = kGI;
    made = 0, possible = false;
    Program p;
    p.key = 9;
    CHECK(drawn(p, true) == -1);
    work();
    CHECK(drawn(p, true) == -1);
    CHECK(p.lit_none == 1 << 5);
    entries.clear();   // (not looked for in the table again)
    CHECK(drawn(p, true) == -1);
    CHECK(jobs.empty());
    CHECK(made == 1);
    possible = true;
}

TEST_CASE("a tinted draw has its tint from the first, and its coat once it is made") {
    rows_on = 0, waits = 0;
    entries.clear(), coming.clear(), jobs.clear();
    const float red[12] = {1, 0, 0, 0.5f}, blue[12] = {0, 0, 1, 0.25f};
    BaseColour one, two;
    REQUIRE(one.add(red));
    REQUIRE(two.add(blue));
    Program p;
    p.key = 10;
    CHECK(drawn(p, false, &one) == 8);   // (waited for)
    CHECK(waits == 1);
    CHECK(drawn(p, true, &one) == 8);   // (its coat being made: not waited for, the tint kept)
    CHECK(waits == 1);
    work();
    CHECK(drawn(p, true, &one) == 12);
    CHECK(drawn(p, true, &one) == 12);
    CHECK(drawn(p, false, &one) == 8);
    CHECK(drawn(p, true, &two) == 8);   // (another part's band: its own variant, waited for)
    CHECK(waits == 2);
    // (a draw of the same program with no tint never takes a tinted one)
    work();
    CHECK(drawn(p, true) == -1);
    work();
    CHECK(drawn(p, true) == 4);
    CHECK(drawn(p, true, &one) == 12);
    CHECK(drawn(p, true) == 4);
    rows_on = kGI;
    CHECK(drawn(p, true, &one) == 9);
    work();
    CHECK(drawn(p, true, &one) == 13);
}

TEST_CASE("a program whose push constants the tint would share is drawn without it") {
    rows_on = 0;
    const float red[12] = {1, 0, 0, 0.5f};
    BaseColour one;
    REQUIRE(one.add(red));
    Program p;
    p.key = 11, p.presence_words = 1;
    CHECK(drawn(p, false, &one) == -1);
    CHECK(jobs.empty());
}

TEST_CASE("a program has eight shapes at most, and those it has stay to be had with other rows") {
    rows_on = 0, made = 0;
    entries.clear(), jobs.clear();
    BaseColour shapes[kColourShapes + 1];
    for (int i = 0; i <= kColourShapes; i++) {
        const float tint[12] = {1, 0, 0, 0.1f * float(i + 1)};
        REQUIRE(shapes[i].add(tint));
    }
    Program p;
    p.key = 13;
    for (int i = 0; i < kColourShapes; i++) CHECK(drawn(p, false, &shapes[i]) == 8);
    CHECK(made == kColourShapes);
    CHECK(drawn(p, false, &shapes[kColourShapes]) == -1);   // (the ninth: the game's own colours, and nothing made)
    CHECK(made == kColourShapes);
    CHECK(jobs.empty());
    rows_on = kGI;
    CHECK(drawn(p, false, &shapes[0]) == 9);   // (a shape it has, with a row switched on: a variant more, no shape more)
    CHECK(made == kColourShapes + 1);
    CHECK(drawn(p, false, &shapes[kColourShapes]) == -1);
    CHECK(made == kColourShapes + 1);
    rows_on = 0;
    CHECK(drawn(p, false, &shapes[1]) == 8);
}

TEST_CASE("a tint whose program's code is not saved yet is tried again after a moment, not at each draw") {
    using Clock = std::chrono::steady_clock;
    rows_on = 0, made = 0, saved = false;
    entries.clear(), jobs.clear();
    const float red[12] = {1, 0, 0, 0.5f};
    BaseColour one;
    REQUIRE(one.add(red));
    Program p;
    p.key = 14;
    const auto before = Clock::now();
    CHECK(drawn(p, false, &one) == -1);
    CHECK(made == 1);
    REQUIRE(entries.at(entry_key(p)).slots.size() == 1);
    Slot& slot = entries.at(entry_key(p)).slots[0];
    CHECK(slot.retry_at >= before + std::chrono::milliseconds(100));
    slot.retry_at = Clock::now() + std::chrono::hours(1);   // (so a slow PC does not get there meanwhile)
    CHECK(drawn(p, false, &one) == -1);
    CHECK(made == 1);
    CHECK(jobs.empty());
    saved = true;
    slot.retry_at = Clock::now();
    CHECK(drawn(p, false, &one) == 8);
    CHECK(made == 2);
}

TEST_CASE("a tint made ready ahead of its first draw waits for nothing, and the draw then finds it") {
    rows_on = 0, waits = 0;
    const float red[12] = {1, 0, 0, 0.5f};
    BaseColour one;
    REQUIRE(one.add(red));
    Program p;
    p.key = 12;
    CHECK(!lit_warm(p, one));
    CHECK(!lit_warm(p, one));
    CHECK(jobs.size() == 1);
    work();
    CHECK(lit_warm(p, one));
    CHECK(drawn(p, false, &one) == 8);
    CHECK(waits == 0);
}

TEST_CASE("a colour just set stops no draw, and its pipelines are made for programs not loaded yet") {
    rows_on = 0, waits = 0, made = 0;
    entries.clear(), jobs.clear(), prepared.clear(), tints.clear();
    const float red[12] = {1, 0, 0, 0.5f}, blue[12] = {0, 0, 1, 0.25f};
    BaseColour one, two;
    REQUIRE(one.add(red));
    REQUIRE(two.add(blue));
    Program kept, p;   // (the cache's copy, and the game's once it is loaded)
    kept.key = p.key = 21, on_disk = &kept;
    tint_prepare(21, one);
    tint_prepare(21, one);   // (each new table asks: once is enough)
    CHECK(jobs.size() == 1);
    CHECK(tint_preparing(21, one.shape_hash));
    CHECK_FALSE(tint_preparing(21, two.shape_hash));
    SUBCASE("drawn meanwhile") {
        CHECK(drawn(p, false, &one) == -1);   // (the game's colours)
        CHECK(drawn(p, true, &one) == -1);
        CHECK(waits == 0);
        CHECK(made == 0);   // (the worker makes it: no draw's job makes another)
        std::erase_if(jobs, [n = 0](const auto&) mutable { return n++ > 0; });   // (the one with the coat aside)
        // (its shader made, its pipelines not yet: drawn with already, so a state no note has is asked for meanwhile, not waited for)
        int seen = -1;
        meanwhile = [&] { seen = drawn(p, false, &one); };
        work();
        meanwhile = nullptr;
        CHECK(seen == 8);
        CHECK_FALSE(tint_preparing(21, one.shape_hash));
        CHECK(drawn(p, false, &one) == 8);
        CHECK(made == 1);
        CHECK(waits == 0);
    }
    SUBCASE("first drawn after, as in water") {
        work();
        CHECK(prepared == std::vector<uint64_t>{lit_mark(kColour, one.shape_hash)});
        CHECK(drawn(p, false, &one) == 8);   // (the tint from the first draw: its pipelines are there)
        CHECK(p.rt_lit[4].load()->variant == prepared[0]);
        CHECK(made == 1);   // (the one prepared: no second copy of its shaders)
        CHECK(waits == 0);
    }
    // (a layout is plain fields, written once: nobody else may hold the program before it is there)
    SUBCASE("drawn while its layout is made") {
        int seen = 0;
        laying = [&] { seen = drawn(p, false, &one); };
        work();
        laying = nullptr;
        CHECK(seen == -1);
        CHECK(drawn(p, false, &one) == 8);
        CHECK(p.rt_lit[4].load()->layout == 1);
        CHECK(made == 1);
    }
    SUBCASE("its layout cannot be made") {
        layout_possible = false;
        work();
        CHECK(prepared.empty());
        CHECK(drawn(p, false, &one) == -1);   // (the game's colours: a program without its layout is given to no draw)
        layout_possible = true;
    }
    SUBCASE("not in the cache") {
        on_disk = nullptr;
        work();
        CHECK(prepared.empty());
        CHECK_FALSE(tint_preparing(21, one.shape_hash));
        CHECK(drawn(p, false, &one) == 8);
    }
    SUBCASE("drawn meanwhile, and not in the cache") {
        on_disk = nullptr;
        CHECK(drawn(p, false, &one) == -1);
        work();
        CHECK(drawn(p, false, &one) == -1);   // (its own is made now, and still not waited for)
        CHECK(waits == 0);
        work();
        CHECK(drawn(p, false, &one) == 8);
    }
    SUBCASE("made by a draw before") {
        tints.clear(), jobs.clear();
        CHECK(drawn(p, false, &one) == 8);
        REQUIRE(made == 1);
        CHECK(p.rt_lit[4].load()->layout == 1);   // (made with it: the worker that borrows it below writes nothing a draw reads)
        layouts = 0;
        tint_prepare(21, one);
        work();
        CHECK(prepared.size() == 1);
        CHECK(layouts == 0);
        CHECK(made == 1);
    }
    on_disk = nullptr;
}
